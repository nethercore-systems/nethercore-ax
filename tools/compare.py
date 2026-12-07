"""Compare compatible copy-floor CSVs: python tools/compare.py base.csv head.csv."""
import csv
import sys
from pathlib import Path


def load(path):
    rows = {}
    with Path(path).open(encoding="utf-8-sig", newline="") as stream:
        reader = csv.reader(stream, strict=True)
        if next(reader, None) != ["case", "mib", "samples", "p50_ns", "p95_ns"]:
            raise ValueError(f"{path}: invalid calibration header")
        for case, mib, samples, p50_ns, p95_ns in reader:
            key = (case, int(mib), int(samples))
            p50, p95 = int(p50_ns), int(p95_ns)
            if key in rows or key[1] <= 0 or key[2] <= 0 or not 0 < p50 <= p95:
                raise ValueError(f"{path}: duplicate or invalid measurement: {key}")
            rows[key] = (p50, p95)
    if not rows:
        raise ValueError(f"{path}: no measurements")
    return rows


def compare(base, head):
    if base.keys() != head.keys():
        raise ValueError("Different scenarios, sizes or sample counts; do not compare.")
    if base.keys() != {("hot-copy-v1", size, 101) for size in (1, 2, 4, 8, 16)}:
        raise ValueError("Expected a complete hot-copy-v1 run: 101 samples at 1/2/4/8/16 MiB.")
    for key in sorted(base):
        yield (*key, *(100 * (b / a - 1) for a, b in zip(base[key], head[key])))


if __name__ == "__main__":
    baseline, candidate = sys.argv[1:]
    print("case,mib,samples,p50_delta_pct,p95_delta_pct")
    for case, mib, n, p50, p95 in compare(load(baseline), load(candidate)):
        print(f"{case},{mib},{n},{p50:+.2f},{p95:+.2f}")

# Temporary CI qualification; do not merge.
