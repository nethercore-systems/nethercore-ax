import hashlib
import subprocess
import unittest
from io import BytesIO
from pathlib import Path

from tick_trace import compare


class TickTrace(unittest.TestCase):
    def test_ordered_starting_saves(self):
        def trace(recording):
            return subprocess.run(
                ["cargo", "run", "--locked", "--quiet", "--bin", "trusted-tick",
                 "--", "trace", recording, "2"],
                cwd=Path(__file__).resolve().parents[1], check=True, stdout=subprocess.PIPE,
                timeout=300,
            ).stdout

        saved = trace("loadout")
        digest = hashlib.sha256((1).to_bytes(4, "little") + b"loadout").hexdigest().encode()
        prefix = b"seed 2 inputs 1f1f001f saves "
        for recording, slots in [("both", b"- -"), ("loadout-swapped", b"- " + digest)]:
            other = trace(recording)
            for left, right in [(saved, other), (other, saved)]:
                with self.assertRaisesRegex(ValueError, "different starting saves"):
                    compare(BytesIO(left), BytesIO(right))
            self.assertEqual(other.splitlines()[0], prefix + slots)
            self.assertEqual(compare(BytesIO(other), BytesIO(other)), 4)

        self.assertEqual(saved.splitlines()[0], prefix + digest + b" -")
        self.assertEqual(compare(BytesIO(saved), BytesIO(saved)), 4)
        with self.assertRaisesRegex(ValueError, "different starting saves"):
            compare(BytesIO(saved), BytesIO(saved.replace(digest, b"0" * 64)))

    def test_first_difference(self):
        header = b"seed 2 inputs 020003 saves - -\n"
        def row(tick, byte):
            return tick + b" " + byte * 20 + b"\n"
        first, second, last = row(b"0", b"02"), row(b"1", b"02"), row(b"2", b"05")
        trace = header + first + second + last
        compare(BytesIO(trace), BytesIO(trace))
        for candidate, error in [
            (trace.replace(b"020003", b"020004"), "input identity"),
            (trace.replace(b"seed 2", b"seed 1"), "input identity"),
            (header + first + last, "tick 1"),
            (header + first + second, "tick 2"),
            (header + second + first + last, "tick 0"),
            (header + first + row(b"1", b"03") + last, "tick 1"),
        ]:
            with self.subTest(candidate=candidate):
                for left, right in [(trace, candidate), (candidate, trace)]:
                    with self.assertRaisesRegex(ValueError, error):
                        compare(BytesIO(left), BytesIO(right))

        # Two identically broken traces must not pass.
        for broken, error in [
            (b"", "input identity"),
            (trace.replace(b" saves - -", b""), "invalid"),
            (trace.replace(b"- -", b"-"), "invalid"),
            (trace.replace(b"- -", b"- - -"), "invalid"),
            (trace.replace(b"- -", b"- " + b"0" * 63), "invalid"),
            (trace.replace(b"- -", b"G" * 64 + b" -"), "invalid"),
            (trace.replace(b"seed 2", b"seed 65536"), "input identity"),
            (header + first + second, "tick 2"),
            (header + second + first + last, "tick 0"),
            (header + first + b"1 zz\n" + last, "tick 1"),
            (header + first + b"1 00\n" + last, "tick 1"),
            (trace + last, "tick 3"),
        ]:
            with self.subTest(broken=broken), self.assertRaisesRegex(ValueError, error):
                compare(BytesIO(broken), BytesIO(broken))
