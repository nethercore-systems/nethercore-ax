"""Compare two bootstrap traces: python tools/tick_trace.py linux.trace windows.trace."""
import re
import sys
from pathlib import Path


def compare(left, right):
    # The hand-authored fixture uses one input byte per tick, not a VM wire format.
    header = left.readline()
    inputs = re.fullmatch(rb"inputs ((?:[0-9a-f]{2})+)\n", header)
    if header != right.readline() or not inputs:
        raise ValueError("different or invalid input identity")

    count = len(inputs[1]) // 2
    for tick in range(count):
        a, b = left.readline(), right.readline()
        prefix = f"{tick} ".encode()
        if not (a.startswith(prefix) and b.startswith(prefix)):
            raise ValueError(f"tick {tick}: missing or out of order")
        if a != b:
            raise ValueError(f"tick {tick}: state bytes differ")
        if not re.fullmatch(rb"(?:[0-9a-f]{2})+\n", a[len(prefix):]):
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
