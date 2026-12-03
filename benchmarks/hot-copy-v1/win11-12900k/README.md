# hot-copy-v1 / Windows 11 / i9-12900K

Five fresh processes, same release executable from `37b8cd29e1b06cfbcbb821c5fb45796b16eefc18` (`cargo build --locked --release --bin copy-floor`). Windows 11 Home build 26200, x86_64-pc-windows-msvc, rustc 1.94.1 (e408947bf), Balanced power scheme, normal priority, affinity mask `0x4` (logical CPU 2). No simultaneous build. Background OS activity and clock speed were not locked. Each CSV is the complete stdout of one run: 8 warmup copies and 101 timed copies per size; percentiles are nearest rank. These are hot-buffer copy times, **not** VM rollback times or frame budgets.

| MiB | Across-run p50 range (ns) | Across-run p95 range (ns) |
| ---: | ---: | ---: |
| 1 | 33,200–34,200 | 36,900–42,500 |
| 2 | 48,800–64,200 | 58,700–80,400 |
| 4 | 98,700–135,600 | 113,800–153,500 |
| 8 | 198,700–209,500 | 232,300–244,600 |
| 16 | 411,600–481,300 | 462,400–562,700 |

To repeat in a fresh output directory, build at the pinned revision and run this in PowerShell from the repository root (`$out` is a new directory):

```powershell
$out = New-Item -ItemType Directory -Path copy-repeats -ErrorAction Stop
$proc = Get-Process -Id $PID
$old = $proc.ProcessorAffinity
try {
    $proc.ProcessorAffinity = 4
    foreach ($i in 1..5) {
        & .\target\release\copy-floor.exe | Set-Content -Encoding ascii "$out/run-$i.csv"
        if ($LASTEXITCODE -ne 0) { throw "copy-floor failed on run $i" }
    }
} finally { $proc.ProcessorAffinity = $old }
python tools/compare.py "$out/run-1.csv" "$out/run-5.csv"
```

Use a new baseline for a change of CPU/core placement, OS, power scheme, toolchain, build flags or workload (including warmup, sample count and size set). Compare the same revision first to see host noise; compare different revisions only for an intentionally matched before/after experiment. Repeat under comparable host load before attributing a delta to code. No threshold is set by these five runs.
