"""Compare two pickup-duel traces: python tools/tick_trace.py linux.trace windows.trace."""
import re
import sys
from pathlib import Path


def read_header(trace):
    # One input byte per tick: ordered slot moves packed into two signed nibbles.
    header = re.fullmatch(
        rb"seed (0|[1-9][0-9]{0,4}) inputs ((?:[0-9a-f]{2})+)"
        rb" saves((?: (?:-|[0-9a-f]{64})){2})\n", trace.readline(),
    )
    if not header or int(header[1]) > 65535:
        raise ValueError("invalid input identity or starting saves")
    return header.groups()


def compare(left, right):
    seed, inputs, saves = read_header(left)
    other_seed, other_inputs, other_saves = read_header(right)
    if (seed, inputs) != (other_seed, other_inputs):
        raise ValueError("different input identity")
    if saves != other_saves:
        raise ValueError("different starting saves")

    count = len(inputs) // 2
    for tick in range(count):
        a, b = left.readline(), right.readline()
        prefix = f"{tick} ".encode()
        if not (a.startswith(prefix) and b.startswith(prefix)):
            raise ValueError(f"tick {tick}: missing or out of order")
        if a != b:
            raise ValueError(f"tick {tick}: state bytes differ")
        if not re.fullmatch(rb"[0-9a-f]{40}\n", a[len(prefix):]):
            raise ValueError(f"tick {tick}: invalid state bytes")
    if left.readline() or right.readline():
        raise ValueError(f"tick {count}: unexpected record after final input")
    return count


if __name__ == "__main__":
    left, right = map(Path, sys.argv[1:])
    try:
        with left.open("rb") as a, right.open("rb") as b:
            print(f"Matched {compare(a, b)} ticks.")
    except (OSError, ValueError) as error:
        sys.exit(str(error))
